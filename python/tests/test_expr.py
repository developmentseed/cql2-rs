import json
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import cql2
import pytest


def test_version() -> None:
    assert isinstance(cql2.__version__, str)
    assert len(cql2.__version__.split(".")) == 3


def test_parse_file(fixtures: Path) -> None:
    cql2.parse_file(fixtures / "text" / "example01.txt")


def test_parse_file_str(fixtures: Path) -> None:
    cql2.parse_file(str(fixtures / "text" / "example01.txt"))


def test_init(example01_text: str) -> None:
    cql2.Expr(example01_text)


def test_parse_json(example01_text: str, example01_json: dict[str, Any]) -> None:
    cql2.parse_json(json.dumps(example01_json))
    with pytest.raises(cql2.ParseError):
        cql2.parse_json(example01_text)


def test_parse_text(example01_text: str, example01_json: dict[str, Any]) -> None:
    cql2.parse_text(example01_text)
    with pytest.raises(cql2.ParseError):
        cql2.parse_text(json.dumps(example01_json))


def test_to_json(example01_text: str) -> None:
    assert cql2.Expr(example01_text).to_json() == {
        "op": "=",
        "args": [{"property": "landsat:scene_id"}, "LC82030282019133LGN00"],
    }


def test_to_text(example01_json: dict[str, Any]) -> None:
    # A cql2-text identifier admits `:`, so the property name is written bare. SQL is quoted
    # separately, by PostgreSQL's rules -- see test_to_sql.
    assert cql2.Expr(example01_json).to_text() == (
        "landsat:scene_id = 'LC82030282019133LGN00'"
    )


def test_to_sql(example01_text: str) -> None:
    sql = cql2.Expr(example01_text).to_sql()
    assert sql == "\"landsat:scene_id\" = 'LC82030282019133LGN00'"


def test_to_sql_names_each_database_function() -> None:
    expr = cql2.Expr("ACCENTI(name) = 'Zoe'")
    assert expr.to_sql() == "unaccent(name) = 'Zoe'"
    assert expr.to_ducksql() == "strip_accents(name) = 'Zoe'"


def test_validate() -> None:
    expr = cql2.Expr(
        {
            "op": "t_before",
            "args": [{"property": "updated_at"}, {"timestamp": "invalid-timestamp"}],
        }
    )
    with pytest.raises(cql2.ValidationError):
        expr.validate()


def test_validator(example01_text: str) -> None:
    validator = cql2.Validator()
    valid = cql2.Expr(example01_text)
    invalid = cql2.Expr(
        {
            "op": "t_before",
            "args": [{"property": "updated_at"}, {"timestamp": "invalid-timestamp"}],
        }
    )
    validator.validate(valid)
    assert validator.is_valid(valid)
    assert not validator.is_valid(invalid)
    with pytest.raises(cql2.ValidationError):
        validator.validate(invalid)


def test_add() -> None:
    assert cql2.Expr("True") + cql2.Expr("false") == cql2.Expr("true AND false")


def test_eq() -> None:
    assert cql2.Expr("True") == cql2.Expr("true")


def test_str() -> None:
    expr = cql2.Expr("landsat:scene_id = 'LC82030282019133LGN00'")
    assert str(expr) == "landsat:scene_id = 'LC82030282019133LGN00'"


def test_repr() -> None:
    expr = cql2.Expr("landsat:scene_id = 'LC82030282019133LGN00'")
    assert repr(expr) == "Expr(landsat:scene_id = 'LC82030282019133LGN00')"


@pytest.mark.parametrize(
    "expr, item, should_match",
    [
        pytest.param(
            "boolfield and 1 + 2 = 3",
            {
                "properties": {
                    "eo:cloud_cover": 10,
                    "datetime": "2020-01-01 00:00:00Z",
                    "boolfield": True,
                }
            },
            True,
            id="pass on bool & cql2 arithmetic",
        ),
        pytest.param(
            "eo:cloud_cover <= 9",
            {
                "properties": {
                    "eo:cloud_cover": 10,
                    "datetime": "2020-01-01 00:00:00Z",
                },
            },
            False,
            id="fail on property value comparison",
        ),
        pytest.param(
            "eo:cloud_cover <= 9",
            {
                "properties": {
                    "eo:cloud_cover": 8,
                    "datetime": "2020-01-01 00:00:00Z",
                },
            },
            True,
            id="pass on property value comparison",
        ),
    ],
)
def test_matches(expr, item, should_match) -> None:
    assert cql2.Expr(expr).matches(item) == should_match


def test_mapping_and_string_constructors_agree() -> None:
    """A mapping is normalized exactly as the equivalent cql2-json text is.

    Without this, ``Expr(dict)`` keeps whatever operator spelling the caller wrote, so ``to_json``
    can emit a name the schema rejects and equality depends on which constructor was used.
    """
    mapping = {
        "op": "t_metby",
        "args": [
            {"interval": ["2020-01-01T00:00:00Z", "2020-01-02T00:00:00Z"]},
            {"interval": ["2020-01-02T00:00:00Z", "2020-01-03T00:00:00Z"]},
        ],
    }
    from_mapping = cql2.Expr(mapping)
    assert from_mapping.to_json()["op"] == "t_metBy"
    assert from_mapping == cql2.Expr(json.dumps(mapping))


def test_reduce() -> None:
    assert cql2.Expr("a < 1 + 1 AND true").reduce().to_text() == "a < 2"
    assert cql2.Expr("a < 2 AND 1 > 2").reduce().to_text() == "false"
    assert cql2.Expr("a + 10").reduce({"a": 5}).to_text() == "15"


def test_parse_file_errors(fixtures: Path) -> None:
    with pytest.raises(OSError):
        cql2.parse_file(fixtures / "missing.txt")


def test_a_filter_nests_at_most_64_levels() -> None:
    # `NOT` around `true` is two levels, and each `NOT` is one more.
    deepest = cql2.Expr("NOT " * 63 + "true")
    for output in (
        deepest.to_text,
        deepest.to_json,
        deepest.to_sql,
        deepest.to_ducksql,
    ):
        output()
    with pytest.raises(ValueError, match="nests deeper than 64 levels"):
        cql2.Expr("NOT " * 64 + "true")
    with pytest.raises(ValueError, match="nests deeper than 64 levels"):
        cql2.Expr("(" * 10_000 + "a = 1" + ")" * 10_000)


def test_a_dict_nests_only_as_deep_as_cql2_json() -> None:
    mapping: dict[str, Any] = {"op": "=", "args": [{"property": "a"}, 1]}
    for _ in range(100):
        mapping = {"op": "not", "args": [mapping]}
    with pytest.raises(Exception, match="recursion limit exceeded"):
        cql2.Expr(mapping)


def test_a_dict_holds_datetimes_and_dates() -> None:
    def equals(value: Any) -> cql2.Expr:
        return cql2.Expr({"op": "=", "args": [{"property": "d"}, value]})

    instant = cql2.Expr("d = TIMESTAMP('2020-01-01T00:00:00Z')")
    assert equals(datetime(2020, 1, 1, tzinfo=timezone.utc)) == instant
    two_hours_east = timezone(timedelta(hours=2))
    assert equals(datetime(2020, 1, 1, 2, tzinfo=two_hours_east)) == instant
    assert equals(date(2020, 1, 1)) == cql2.Expr("d = DATE('2020-01-01')")
    # CQL2 timestamps are in UTC.
    assert equals(datetime(2020, 1, 1)) == instant
    with pytest.raises(TypeError, match="not JSON serializable"):
        equals(object())


def test_invalid_input_raises_parse_error() -> None:
    assert issubclass(cql2.ParseError, ValueError)
    with pytest.raises(cql2.ParseError):
        cql2.Expr("a = = 1")
    with pytest.raises(cql2.ParseError):
        cql2.Expr({"op": "=", "args": 5})
