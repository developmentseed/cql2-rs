use cql2::Expr;
use rstest::rstest;
use serde_json::{json, Value};
use std::path::Path;

fn read_lines(filename: impl AsRef<Path>) -> Vec<String> {
    std::fs::read_to_string(filename)
        .unwrap() // panic on possible file-reading errors
        .lines() // split the string into an iterator of string slices
        .map(String::from) // make each slice into a string
        .collect() // gather them together into a vector
}
fn validate_reduction(a: String, b: String) {
    let properties: Value = json!(
        {
            "properties": {
                "eo:cloud_cover": 10,
                "boolfalse": false,
                "booltrue": true,
                "stringfield": "string",
                "tsfield": {"timestamp": "2020-01-01 00:00:00Z"},
                "tstarr": [1,2,3]
            },
            "geometry": {"type": "Point", "coordinates": [-93.0, 45]},
            "datetime": "2020-01-01 00:00:00Z"
        }
    );
    let inexpr: Expr = a.parse().unwrap();
    let reduced = inexpr.reduce(Some(&properties)).unwrap();
    let outexpr: Expr = b.parse().unwrap();
    assert_eq!(reduced, outexpr);
}

#[rstest]
fn validate_reduce_fixtures() {
    let lines = read_lines("tests/reductions.txt");
    let a = lines.clone().into_iter().step_by(2);
    let b = lines.clone().into_iter().skip(1).step_by(2);
    let zipped = a.zip(b);
    for (a, b) in zipped {
        validate_reduction(a, b);
    }
}

/// The three truth values, as the expressions that denote them.
fn truth(value: Option<bool>) -> Expr {
    match value {
        Some(v) => Expr::Bool(v),
        None => Expr::Null,
    }
}

fn operation(op: &str, args: Vec<Expr>) -> Expr {
    Expr::Operation {
        op: op.to_string(),
        args: args.into_iter().map(Box::new).collect(),
    }
}

/// An operand whose value is not known at reduction time, as distinct from NULL.
fn unknown() -> Expr {
    Expr::Property {
        property: "unresolved".to_string(),
    }
}

const TRUE: Option<bool> = Some(true);
const FALSE: Option<bool> = Some(false);
const NULL: Option<bool> = None;

/// Kleene's three-valued logic, the same `AND`, `OR` and `NOT` SQL and OGC 21-065r2 define.
///
/// The absorbing rows are the ones that distinguish it from propagating NULL blindly: `FALSE AND
/// NULL` is FALSE and `TRUE OR NULL` is TRUE, because the other operand already decides the answer.
#[test]
fn kleene_truth_table() {
    const AND: &[(Option<bool>, Option<bool>, Option<bool>)] = &[
        (TRUE, TRUE, TRUE),
        (TRUE, FALSE, FALSE),
        (TRUE, NULL, NULL),
        (FALSE, TRUE, FALSE),
        (FALSE, FALSE, FALSE),
        (FALSE, NULL, FALSE),
        (NULL, TRUE, NULL),
        (NULL, FALSE, FALSE),
        (NULL, NULL, NULL),
    ];
    const OR: &[(Option<bool>, Option<bool>, Option<bool>)] = &[
        (TRUE, TRUE, TRUE),
        (TRUE, FALSE, TRUE),
        (TRUE, NULL, TRUE),
        (FALSE, TRUE, TRUE),
        (FALSE, FALSE, FALSE),
        (FALSE, NULL, NULL),
        (NULL, TRUE, TRUE),
        (NULL, FALSE, NULL),
        (NULL, NULL, NULL),
    ];
    const NOT: &[(Option<bool>, Option<bool>)] = &[(TRUE, FALSE), (FALSE, TRUE), (NULL, NULL)];

    for (op, table) in [("and", AND), ("or", OR)] {
        for (left, right, expected) in table {
            let expr = operation(op, vec![truth(*left), truth(*right)]);
            assert_eq!(
                expr.clone().reduce(None).expect("connectives reduce"),
                truth(*expected),
                "{} is not {:?}",
                expr.to_text().expect("renders as text"),
                truth(*expected)
            );
        }
    }
    for (operand, expected) in NOT {
        let expr = operation("not", vec![truth(*operand)]);
        assert_eq!(
            expr.clone().reduce(None).expect("negation reduces"),
            truth(*expected),
            "{} is not {:?}",
            expr.to_text().expect("renders as text"),
            truth(*expected)
        );
    }
}

/// Anything compared with NULL is NULL, whichever side the NULL is on.
#[test]
fn comparison_with_null_is_null() {
    for op in ["=", "<>", "<", "<=", ">", ">="] {
        for args in [
            vec![Expr::Null, Expr::Float(1.0)],
            vec![Expr::Float(1.0), Expr::Null],
            vec![Expr::Null, Expr::Null],
            vec![Expr::Literal("a".to_string()), Expr::Null],
        ] {
            let expr = operation(op, args);
            assert_eq!(
                expr.clone().reduce(None).expect("comparison reduces"),
                Expr::Null,
                "{} is not NULL",
                expr.to_text().expect("renders as text")
            );
        }
    }
}

/// An absorbing operand decides the answer even when the other one is not known yet.
#[test]
fn absorbing_operands_fold_over_unknowns() {
    assert_eq!(
        operation("and", vec![Expr::Bool(false), unknown()])
            .reduce(None)
            .unwrap(),
        Expr::Bool(false)
    );
    assert_eq!(
        operation("or", vec![Expr::Bool(true), unknown()])
            .reduce(None)
            .unwrap(),
        Expr::Bool(true)
    );
}

/// NULL beside an operand that is not known yet leaves the connective unfolded.
///
/// `unknown AND NULL` is FALSE if the unknown turns out to be FALSE and NULL otherwise, so there is
/// no answer to fold to; the predicate has to survive for whoever can evaluate it.
#[test]
fn null_beside_an_unknown_stays_unfolded() {
    for op in ["and", "or"] {
        let reduced = operation(op, vec![unknown(), Expr::Null])
            .reduce(None)
            .expect("expression reduces");
        match &reduced {
            Expr::Operation { op: name, args } => {
                assert_eq!(name, op);
                assert!(
                    args.iter().any(|a| matches!(a.as_ref(), Expr::Null)),
                    "the NULL operand was dropped from {reduced:?}"
                );
                assert!(
                    args.iter().any(|a| a.as_ref() == &unknown()),
                    "the unknown operand was dropped from {reduced:?}"
                );
            }
            other => panic!("expected {op} to survive, got {other:?}"),
        }
    }
}

/// An unresolved operand is not NULL, and must not be folded into one.
///
/// Without an item, a property cannot be evaluated *here*; the predicate has to keep its shape so
/// it can be pushed down to a database or evaluated against an item. Against an item that doesn't
/// have the property, it is NULL, so the item doesn't match, and asking is not an error.
#[test]
fn an_unresolved_property_is_not_null() {
    let record = json!({"properties": {"other": 1}});
    for source in [
        "t_intersects(ts_start, DATE('2020-02-01'))",
        "s_intersects(geom, POINT(0 0))",
        "missing = 1",
        "missing + 1 = 2",
    ] {
        let expr: Expr = source.parse().unwrap();
        let reduced = expr.clone().reduce(None).expect("reduces");
        assert!(
            matches!(reduced, Expr::Operation { .. }),
            "{source} folded to {reduced:?} instead of staying unfolded"
        );
        // The record does not satisfy it either way, and asking is not an error.
        assert!(expr
            .filter(std::slice::from_ref(&record))
            .unwrap()
            .is_empty());
    }
}

/// Without an item, AND and OR keep their unknown operands: once each, without a TRUE that AND
/// ignores, and with the FALSE that OR keeps.
#[test]
fn connectives_keep_unknown_operands_without_an_item() {
    for (filter, expected) in [
        ("a and b and c and a and a", "a and b and c"),
        ("false or c=3 or c=3", "c=3 or false"),
        ("true and c=3", "c=3"),
    ] {
        let expr: Expr = filter.parse().unwrap();
        let expected: Expr = expected.parse().unwrap();
        assert_eq!(expr.reduce(None).unwrap(), expected, "{filter}");
    }
}

/// CQL2 reads a property the item doesn't have as NULL, so a comparison with it reduces to NULL, is
/// not a match, and asking is not an error (21-065r2, "or `NULL` if unset").
#[test]
fn a_missing_property_is_null_when_matching() {
    let item = json!({"properties": {"other": 1}});
    for (filter, reduced, expected) in [
        ("missing = 1", Expr::Null, false),
        ("NOT (missing = 1)", Expr::Null, false),
        ("missing IS NULL", Expr::Bool(true), true),
        ("missing = 1 OR other = 1", Expr::Bool(true), true),
        (
            "t_intersects(interval(missing, '..'), interval('2020-01-01', '2021-01-01'))",
            Expr::Null,
            false,
        ),
    ] {
        let expr: Expr = filter.parse().unwrap();
        assert_eq!(
            expr.clone().reduce(Some(&item)).unwrap(),
            reduced,
            "{filter}"
        );
        assert_eq!(
            expr.clone().matches(Some(&item)).unwrap(),
            expected,
            "{filter}"
        );
        assert_eq!(
            expr.filter(std::slice::from_ref(&item)).unwrap().len(),
            usize::from(expected),
            "{filter}"
        );
    }
}

/// A name is looked up under `properties` first, then among the item's own members, so a feature's
/// GeoJSON `type` doesn't hide a property called `type`, and `id` still works.
#[test]
fn properties_are_looked_up_before_the_items_own_members() {
    let item = json!({"type": "Feature", "id": "x1", "properties": {"type": "park"}});
    for filter in ["type = 'park'", "id = 'x1'"] {
        let expr: Expr = filter.parse().unwrap();
        assert!(expr.matches(Some(&item)).unwrap(), "{filter}");
    }
    // A property that is there with a JSON null is NULL, not the item's own member.
    let item = json!({"type": "Feature", "properties": {"type": null}});
    let expr: Expr = "type IS NULL".parse().unwrap();
    assert!(expr.matches(Some(&item)).unwrap());
}

/// A dot in a name steps into an object, or by number into an array. Nothing else in a name is
/// special: `<`, `>` and a backslash are plain characters, which these keys don't have.
#[test]
fn dot_paths_step_into_objects_and_arrays() {
    let item = json!({"properties": {"a": {"b": 1}, "bands": [10, 20, 30], "c.d": 2}});
    for (property, value, expected) in [
        ("a.b", 1, true),
        ("bands.0", 10, true),
        ("bands.<", 10, false),
        ("bands.>", 30, false),
        ("c\\\\.d", 2, false),
    ] {
        let filter = format!(r#"{{"op":"=","args":[{{"property":"{property}"}},{value}]}}"#);
        let expr: Expr = filter.parse().unwrap();
        assert_eq!(expr.matches(Some(&item)).unwrap(), expected, "{property}");
    }
}

/// An interval with a NULL end is unknown, so a temporal predicate over it is NULL, as CQL2 says of
/// a NULL operand; under NOT it stays NULL rather than turning true.
#[test]
fn an_interval_with_a_null_end_is_unknown() {
    let item = json!({"properties": {"start": "2020-06-01T00:00:00Z", "end": null}});
    for filter in [
        "t_intersects(interval(start, end), interval('2020-01-01', '2021-01-01'))",
        "NOT t_intersects(interval(start, end), interval('2020-01-01', '2021-01-01'))",
    ] {
        let expr: Expr = filter.parse().unwrap();
        assert_eq!(
            expr.clone().reduce(Some(&item)).unwrap(),
            Expr::Null,
            "{filter}"
        );
        assert!(!expr.matches(Some(&item)).unwrap(), "{filter}");
    }
}

/// `filter` keeps exactly the items `matches` says true for, so a function cql2 can't evaluate is
/// an error in both, rather than a skipped item in one.
#[test]
fn filter_fails_where_matches_fails() {
    let item = json!({"properties": {"a": 1}});
    let expr: Expr = "foo(a) = 1".parse().unwrap();
    assert!(expr.clone().matches(Some(&item)).is_err());
    assert!(expr.filter(std::slice::from_ref(&item)).is_err());
}

/// A record is admitted only when the predicate is TRUE of it: NULL does not pass.
#[test]
fn filter_admits_only_a_true_predicate() {
    let items = vec![
        json!({"properties": {"intfield": 1}}),
        json!({"properties": {"intfield": 2}}),
    ];

    // `intfield = 1 OR NULL` is TRUE of the first record — TRUE absorbs the NULL — and NULL of the
    // second, where `FALSE OR NULL` is all that is left.
    let expr: Expr = "intfield = 1 or null".parse().unwrap();
    let filtered = expr.filter(&items).expect("filter runs");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0]["properties"]["intfield"], 1);

    // The same predicate under `AND`: FALSE absorbs, so the second record is FALSE and the first is
    // NULL. Neither passes.
    let expr: Expr = "intfield = 1 and null".parse().unwrap();
    assert!(expr.filter(&items).expect("filter runs").is_empty());

    // A predicate that is TRUE of both admits both.
    let expr: Expr = "intfield > 0".parse().unwrap();
    assert_eq!(expr.filter(&items).expect("filter runs").len(), 2);
}

/// A NULL predicate is not a match, and asking is not an error.
#[test]
fn matches_reports_a_null_predicate_as_no_match() {
    let record = json!({"properties": {"intfield": 1}});
    for source in ["null", "intfield = 1 and null", "not null", "null = 1"] {
        let expr: Expr = source.parse().unwrap();
        assert!(
            !expr
                .matches(Some(&record))
                .expect("a NULL answer is not an error"),
            "{source} should not match"
        );
    }
}

/// `IN` reads as a chain of equalities, so a NULL candidate follows the same logic.
#[test]
fn in_with_a_null_candidate() {
    // A match decides the answer.
    let expr: Expr = "2 in (null, 2)".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(true));
    // Without one, the NULL leaves it unknown rather than false.
    let expr: Expr = "1 in (null, 2)".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Null);
    let expr: Expr = "1 in (2, 3)".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(false));
}

/// A match ends the scan, as it does in `x = a OR x = b`, so a later candidate that
/// can't be compared is never looked at.
#[test]
fn in_stops_at_the_first_match() {
    let expr: Expr = "DATE('2020-01-01') in (DATE('2020-01-01'), DATE('not a date'))"
        .parse()
        .unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(true));
    // Without a match, the bad candidate is reached and reported.
    let expr: Expr = "DATE('2020-01-02') in (DATE('2020-01-01'), DATE('not a date'))"
        .parse()
        .unwrap();
    assert!(expr.reduce(None).is_err());
}

/// `reduce` must not constant-fold `IS NULL` when there is no data context,
/// because the value of the operand is unknown.
#[test]
fn is_null_not_folded_without_context() {
    let expr: Expr = "numeric IS NULL".parse().unwrap();
    let reduced = expr.reduce(None).unwrap();
    match reduced {
        Expr::Operation { op, args } => {
            assert_eq!(op, "isNull");
            assert_eq!(
                *args[0],
                Expr::Property {
                    property: "numeric".to_string()
                }
            );
        }
        other => panic!("expected the IS NULL predicate to be preserved, got {other:?}"),
    }
}

/// With a concrete record we *can* fold `IS NULL`: a present, non-null value is
/// not null, an absent field is treated as null, and literals fold regardless of
/// the data context.
#[test]
fn is_null_folds_with_known_value() {
    let present = json!({"properties": {"numeric": 5}});
    let present_null = json!({"properties": {"numeric": null}});
    let absent = json!({"properties": {"other": 5}});

    let expr: Expr = "numeric IS NULL".parse().unwrap();
    assert_eq!(expr.reduce(Some(&present)).unwrap(), Expr::Bool(false));

    let expr: Expr = "numeric IS NULL".parse().unwrap();
    assert_eq!(expr.reduce(Some(&present_null)).unwrap(), Expr::Bool(true));

    let expr: Expr = "numeric IS NULL".parse().unwrap();
    assert_eq!(expr.reduce(Some(&absent)).unwrap(), Expr::Bool(true));

    let expr: Expr = "null IS NULL".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(true));

    let expr: Expr = "1 IS NULL".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(false));
}

/// `reduce` must not cancel out the `IN` operator by treating the property
/// identifier as a string literal.
#[test]
fn in_not_folded_without_context() {
    let expr: Expr = "cityName IN ('Toronto','Frankfurt','Tokyo','New York')"
        .parse()
        .unwrap();
    let reduced = expr.reduce(None).unwrap();
    match reduced {
        Expr::Operation { op, args } => {
            assert_eq!(op, "in");
            assert_eq!(
                *args[0],
                Expr::Property {
                    property: "cityName".to_string()
                }
            );
        }
        other => panic!("expected the IN predicate to be preserved, got {other:?}"),
    }
}

/// `IN` still folds when every operand is a known value.
#[test]
fn in_still_folds_for_known_values() {
    let expr: Expr = "'b' IN ('a','b','c')".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(true));

    let expr: Expr = "'z' IN ('a','b','c')".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(false));
}

/// `div` is integer division, which is what makes it an operator distinct from `/`.
///
/// The quotient is truncated toward zero, so `-5 div 2` is -2 rather than -3: that is what Rust's
/// `/` does on integers, what PostgreSQL's `/` and `div()` do, and what the SQL standard requires.
#[test]
fn div_is_integer_division() {
    const CASES: &[(f64, f64, f64)] = &[
        (5.0, 2.0, 2.0),
        (7.0, 7.0, 1.0),
        (1.0, 3.0, 0.0),
        (0.0, 5.0, 0.0),
        // Truncation toward zero, on each combination of signs.
        (-5.0, 2.0, -2.0),
        (5.0, -2.0, -2.0),
        (-5.0, -2.0, 2.0),
    ];
    for (left, right, expected) in CASES {
        let expr = operation("div", vec![Expr::Float(*left), Expr::Float(*right)]);
        assert_eq!(
            expr.clone().reduce(None).expect("div reduces"),
            Expr::Float(*expected),
            "{} is not {expected}",
            expr.to_text().expect("renders as text")
        );
    }

    // Written infix in cql2-text, the same operator.
    let expr: Expr = "5 div 2".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Float(2.0));
    // And distinct from `/`, which is exact.
    let expr: Expr = "5 / 2".parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Float(2.5));
}

/// Dividing by zero has no integer answer, so `div` is left unfolded rather than panicking or
/// inventing the infinity that `/` yields.
#[test]
fn div_by_zero_is_left_unfolded() {
    let expr: Expr = "5 div 0".parse().unwrap();
    let reduced = expr.reduce(None).expect("div by zero is not an error");
    assert_eq!(
        reduced,
        operation("div", vec![Expr::Float(5.0), Expr::Float(0.0)])
    );
    assert_eq!(reduced.to_text().unwrap(), "div(5, 0)");
}

/// An arithmetic operation over any number of operands folds, chained to the left.
///
/// cql2-json can hold any number of operands — `{"op": "-", "args": [10, 3, 2]}` — and both
/// renderings write that as `10 - 3 - 2`, which reads as `(10 - 3) - 2`. `reduce` has to agree, and
/// for `-` and `/` the direction of the fold is the whole of the answer: 5, not 9.
#[test]
fn nary_arithmetic_folds_to_the_left() {
    // Operator, operands, and the value a left fold gives, at two, three and four operands.
    const CASES: &[(&str, &[f64], f64)] = &[
        ("+", &[10.0, 3.0], 13.0),
        ("+", &[10.0, 3.0, 2.0], 15.0),
        ("+", &[10.0, 3.0, 2.0, 4.0], 19.0),
        ("-", &[10.0, 3.0], 7.0),
        ("-", &[10.0, 3.0, 2.0], 5.0),
        ("-", &[10.0, 3.0, 2.0, 4.0], 1.0),
        ("*", &[10.0, 3.0], 30.0),
        ("*", &[10.0, 3.0, 2.0], 60.0),
        ("*", &[10.0, 3.0, 2.0, 4.0], 240.0),
        ("/", &[64.0, 4.0], 16.0),
        ("/", &[64.0, 4.0, 2.0], 8.0),
        ("/", &[64.0, 4.0, 2.0, 8.0], 1.0),
        ("%", &[23.0, 10.0], 3.0),
        ("%", &[23.0, 10.0, 2.0], 1.0),
        ("%", &[23.0, 10.0, 2.0, 1.0], 0.0),
    ];

    for (op, operands, expected) in CASES {
        let expr = Expr::Operation {
            op: op.to_string(),
            args: operands.iter().map(|n| Box::new(Expr::Float(*n))).collect(),
        };
        assert_eq!(
            expr.clone().reduce(None).expect("n-ary arithmetic reduces"),
            Expr::Float(*expected),
            "{} did not fold to the left",
            expr.to_text().expect("renders as text")
        );
    }
}

/// An explicitly right-nested operand means what it says, and is not flattened into the chain.
#[test]
fn right_nested_arithmetic_keeps_its_grouping() {
    for (source, expected) in [
        ("10 - (3 - 2)", 9.0),
        ("10 - 3 - 2", 5.0),
        ("64 / (4 / 2)", 32.0),
        ("64 / 4 / 2", 8.0),
    ] {
        let expr: Expr = source.parse().expect("expression parses");
        assert_eq!(
            expr.reduce(None).expect("expression reduces"),
            Expr::Float(expected),
            "{source} did not evaluate as written"
        );
    }
}

/// A chain that cannot be folded keeps the flat shape it came in with.
///
/// Half of a chain folding would leave a nested operation where both renderings expect a flat one.
#[test]
fn unfoldable_arithmetic_chains_are_left_alone() {
    let expr = Expr::Operation {
        op: "+".to_string(),
        args: vec![
            Box::new(Expr::Property {
                property: "unknown".to_string(),
            }),
            Box::new(Expr::Float(3.0)),
            Box::new(Expr::Float(2.0)),
        ],
    };
    let reduced = expr.clone().reduce(None).expect("expression reduces");
    assert_eq!(reduced, expr);
    assert_eq!(reduced.to_text().unwrap(), "unknown + 3 + 2");
}

/// A negative number literal must parse to a negative literal, not be expanded
/// as `-1 * n`.
#[test]
fn negative_number_literal() {
    let expr: Expr = "property > -2".parse().unwrap();
    assert_eq!(expr.to_text().unwrap(), "property > -2");
    match &expr {
        Expr::Operation { op, args } => {
            assert_eq!(op, ">");
            assert_eq!(*args[1], Expr::Float(-2.0));
        }
        other => panic!("expected a comparison operation, got {other:?}"),
    }

    let expr: Expr = "property > -3.14".parse().unwrap();
    assert_eq!(expr.to_text().unwrap(), "property > -3.14");

    // Negating a non-literal (e.g. a property) is still expressed as `-1 * x`.
    let expr: Expr = "-foo".parse().unwrap();
    assert_eq!(expr.to_text().unwrap(), "-1 * foo");
}

/// The relations of a collection holding a line and a polygon, as GEOS (PostGIS) computes them:
/// the line meets the box only at its corner (2 2), so the two touch and do not overlap.
#[test]
#[ignore = "geo 0.34 computes the wrong DE-9IM matrix for a collection holding a line and a polygon"]
fn a_collection_of_a_line_and_a_polygon_relates_as_in_geos() {
    let collection = "GEOMETRYCOLLECTION(LINESTRING(0 0,3 3),POLYGON((0 0,1 0,1 1,0 1,0 0)))";
    let square = "POLYGON((2 0,4 0,4 2,2 2,2 0))";
    for (op, expected) in [
        ("s_intersects", true),
        ("s_disjoint", false),
        ("s_touches", true),
        ("s_overlaps", false),
        ("s_crosses", false),
        ("s_within", false),
        ("s_contains", false),
        ("s_equals", false),
    ] {
        let expr: Expr = format!("{op}({collection}, {square})").parse().unwrap();
        assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(expected), "{op}");
    }
}

#[test]
fn a_function_this_crate_does_not_define_is_not_folded_over_null() {
    // The function may accept NULL, so its result is unknown.
    let expr: Expr = serde_json::from_value(json!({"op": "myfunction", "args": [null]})).unwrap();
    assert_eq!(expr.clone().reduce(None).unwrap(), expr);
}

/// A timestamp or date literal can be on either side of a comparison: `literal < property` is
/// `property > literal`.
#[test]
fn a_temporal_literal_compares_the_same_on_either_side() {
    let item = json!({"properties": {"ts": "2020-01-02T00:00:00Z", "d": "2020-01-02"}});
    // A property, and literals earlier than, equal to and later than its value.
    let literals = [
        (
            "ts",
            [
                "TIMESTAMP('2020-01-01T00:00:00Z')",
                "TIMESTAMP('2020-01-02T00:00:00Z')",
                "TIMESTAMP('2020-01-03T00:00:00Z')",
            ],
        ),
        (
            "d",
            [
                "DATE('2020-01-01')",
                "DATE('2020-01-02')",
                "DATE('2020-01-03')",
            ],
        ),
    ];
    // An operator, the same one with its sides swapped, and its answer for each literal.
    let operators = [
        ("=", "=", [false, true, false]),
        ("<>", "<>", [true, false, true]),
        ("<", ">", [true, false, false]),
        ("<=", ">=", [true, true, false]),
        (">", "<", [false, false, true]),
        (">=", "<=", [false, true, true]),
    ];
    for (property, literals) in literals {
        for (op, flipped, answers) in operators {
            for (literal, expected) in literals.iter().zip(answers) {
                for text in [
                    format!("{literal} {op} {property}"),
                    format!("{property} {flipped} {literal}"),
                ] {
                    let expr: Expr = text.parse().unwrap();
                    assert_eq!(expr.matches(Some(&item)).unwrap(), expected, "{text}");
                }
            }
        }
    }
}

/// A comparison with NULL is NULL, which is not a match.
#[test]
fn a_comparison_with_a_null_property_is_not_a_match() {
    let expr: Expr = "x = 1".parse().unwrap();
    let item = json!({"properties": {"x": null}});
    assert!(!expr.matches(Some(&item)).unwrap());
}

/// The candidates of `IN` are evaluated and compared as `=` compares them.
#[test]
fn in_evaluates_its_candidates() {
    for (filter, expected) in [
        ("3 IN (1 + 2, 5)", true),
        ("3 IN (1 + 1, 5)", false),
        ("casei('Kiev') IN (casei('KIEV'))", true),
        (
            "DATE('2021-04-16') IN (DATE('2021-04-16'), DATE('2022-04-16'))",
            true,
        ),
        (
            "TIMESTAMP('2022-04-16T10:13:19Z') IN (TIMESTAMP('2022-04-16T10:13:20Z'))",
            false,
        ),
    ] {
        let expr: Expr = filter.parse().unwrap();
        assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(expected), "{filter}");
    }
}

/// A chain with an unknown operand can't be folded to a number, so it comes back as written, however
/// long it is.
#[test]
fn a_long_chain_with_an_unknown_operand_is_left_as_written() {
    let operands: Vec<String> = std::iter::once(r#"{"property":"a"}"#.to_string())
        .chain((0..10_000).map(|i| i.to_string()))
        .collect();
    let json = format!(r#"{{"op":"+","args":[{}]}}"#, operands.join(","));
    let expr: Expr = json.parse().unwrap();
    assert_eq!(expr.clone().reduce(None).unwrap(), expr);
}

/// `x IN (a, b)` folds as `x = a OR x = b`: a match decides it, a NULL without a match leaves it
/// unknown, and a candidate `=` can't compare (`1 = '1'`) leaves it as written unless another
/// candidate matches.
#[test]
fn in_folds_as_an_or_of_equalities() {
    for (filter, expected) in [
        ("1 IN (2, 3)", Expr::Bool(false)),
        ("1 IN (NULL, 1)", Expr::Bool(true)),
        ("1 IN (NULL, 2)", Expr::Null),
        ("1 IN ('1', 1)", Expr::Bool(true)),
        ("1 IN ('1', 2)", "1 IN ('1', 2)".parse().unwrap()),
    ] {
        let expr: Expr = filter.parse().unwrap();
        assert_eq!(expr.reduce(None).unwrap(), expected, "{filter}");
    }
}

/// A long list is compared against the left side without copying it once per candidate, which
/// for these sizes took about 10 GB.
#[test]
fn a_large_left_side_with_many_candidates_reduces() {
    let candidates: Vec<String> = (0..10_000).map(|i| format!("\"v{i}\"")).collect();
    let json = format!(
        r#"{{"op":"in","args":["{}",[{}]]}}"#,
        "x".repeat(1_000_000),
        candidates.join(",")
    );
    let expr: Expr = json.parse().unwrap();
    assert_eq!(expr.reduce(None).unwrap(), Expr::Bool(false));
}

/// `x BETWEEN a AND b` is `x >= a AND x <= b`, for dates and timestamps too.
#[test]
fn between_agrees_with_its_two_comparisons() {
    let item = json!({"properties": {
        "datetime": "2024-06-15T12:00:00Z", "day": "2024-06-15", "cloud": 10, "name": "m"
    }});
    let year = (
        "TIMESTAMP('2024-01-01T00:00:00Z')",
        "TIMESTAMP('2024-12-31T00:00:00Z')",
    );
    for (value, (low, high), expected) in [
        ("datetime", year, true),
        ("TIMESTAMP('2024-06-15T12:00:00Z')", year, true),
        (
            "datetime",
            ("DATE('2024-06-01')", "DATE('2024-06-30')"),
            true,
        ),
        ("day", ("DATE('2024-06-01')", "DATE('2024-06-30')"), true),
        ("DATE('2024-06-15')", year, true),
        (
            "datetime",
            ("TIMESTAMP('2024-07-01T00:00:00Z')", year.1),
            false,
        ),
        (
            "datetime",
            (year.0, "TIMESTAMP('2024-06-01T00:00:00Z')"),
            false,
        ),
        ("day", ("DATE('2024-07-01')", "DATE('2024-07-31')"), false),
        ("cloud", ("5", "10"), true),
        ("cloud", ("11", "20"), false),
        ("name", ("'a'", "'z'"), true),
    ] {
        let between: Expr = format!("{value} BETWEEN {low} AND {high}").parse().unwrap();
        let comparisons: Expr = format!("{value} >= {low} AND {value} <= {high}")
            .parse()
            .unwrap();
        assert_eq!(
            comparisons.matches(Some(&item)).unwrap(),
            expected,
            "{between:?}"
        );
        assert_eq!(
            between.clone().matches(Some(&item)).unwrap(),
            expected,
            "{between:?}"
        );
    }
}

/// A bound of a kind `>=` can't compare leaves the `BETWEEN` as it was written.
#[test]
fn between_keeps_bounds_it_cannot_compare() {
    let expr: Expr = "2 BETWEEN '1' AND '3'".parse().unwrap();
    assert_eq!(expr.clone().reduce(None).unwrap(), expr);
}
