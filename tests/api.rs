//! Conversions and helpers of the public API that the other tests do not reach.

use cql2::{DateRange, Error, Expr, ToSqlAst, Validator};
use geo::BoundingRect;
use geo_types::Geometry as GeoGeometry;
use serde_json::{json, Value};
use std::collections::HashSet;

#[test]
fn an_expression_converts_to_a_number_from_a_number_or_a_numeric_string() {
    assert_eq!(f64::try_from(Expr::Float(2.5)).unwrap(), 2.5);
    assert_eq!(
        f64::try_from(Expr::Literal("-1e3".into())).unwrap(),
        -1000.0
    );
    assert!(matches!(
        f64::try_from(Expr::Literal("x".into())),
        Err(Error::ParseFloat(_))
    ));
    assert!(matches!(
        f64::try_from(Expr::Bool(true)),
        Err(Error::ExprToF64(_))
    ));
}

#[test]
fn an_expression_converts_to_a_string_from_a_scalar() {
    assert_eq!(String::try_from(Expr::Literal("x".into())).unwrap(), "x");
    assert_eq!(String::try_from(Expr::Bool(false)).unwrap(), "false");
    assert_eq!(
        String::try_from(Expr::Float(3.0))
            .unwrap()
            .parse::<f64>()
            .unwrap(),
        3.0
    );
    assert!(String::try_from(Expr::Null).is_err());
}

#[test]
fn an_array_converts_to_the_set_of_its_items_as_cql2_text() {
    let array: Expr = "('x', 1, 'x')".parse().unwrap();
    let set = HashSet::<String>::try_from(array).unwrap();
    assert_eq!(set, HashSet::from(["'x'".to_string(), "1".to_string()]));
    assert!(HashSet::<String>::try_from(Expr::Literal("x".into())).is_err());
}

#[test]
fn a_geometry_or_a_bbox_converts_to_geo_types() {
    let point: Expr = "POINT(1 2)".parse().unwrap();
    assert_eq!(
        GeoGeometry::try_from(point).unwrap(),
        GeoGeometry::Point((1.0, 2.0).into())
    );
    let bbox: Expr = "BBOX(0, 0, 1, 2)".parse().unwrap();
    let rect = GeoGeometry::try_from(bbox)
        .unwrap()
        .bounding_rect()
        .unwrap();
    assert_eq!(
        (rect.min(), rect.max()),
        ((0.0, 0.0).into(), (1.0, 2.0).into())
    );
    assert!(matches!(
        GeoGeometry::try_from(Expr::Float(1.0)),
        Err(Error::ExprToGeom(_))
    ));
}

#[test]
fn an_expression_converts_to_its_cql2_json_value() {
    let expr: Expr = "a = 'x'".parse().unwrap();
    assert_eq!(
        Value::try_from(expr).unwrap(),
        json!({"op": "=", "args": [{"property": "a"}, "x"]})
    );
}

#[test]
fn pretty_json_parses_back() {
    let expr: Expr = "a = 1 AND s_intersects(g, POINT(1 2))".parse().unwrap();
    let pretty = expr.to_json_pretty().unwrap();
    assert!(pretty.contains('\n'));
    assert_eq!(cql2::parse_json(&pretty).unwrap(), expr);
}

#[test]
fn parse_file_reads_either_encoding() {
    let text = cql2::parse_file("examples/text/example01.txt").unwrap();
    let json = cql2::parse_file("examples/json/example01.json").unwrap();
    assert_eq!(text, json);
    assert!(matches!(
        cql2::parse_file("examples/no-such-file.txt"),
        Err(Error::Io(_))
    ));
}

#[test]
fn the_validator_reports_each_error() {
    let validator = Validator::new().unwrap();
    let valid = json!({"op": "=", "args": [{"property": "a"}, 1]});
    let invalid = json!({"op": "=", "args": [{"property": "a"}]});
    assert_eq!(validator.apply(&valid)["valid"], true);
    assert_eq!(validator.apply(&invalid)["valid"], false);
    assert_eq!(validator.iter_errors(&valid).count(), 0);
    assert!(validator.iter_errors(&invalid).count() > 0);
}

#[test]
fn the_operator_lists_name_the_schema_spellings() {
    assert!(cql2::TEMPORALOPS.contains(&"t_metBy"));
    assert!(cql2::ARRAYOPS.contains(&"a_containedBy"));
    for op in cql2::SPATIALOPS {
        let expr: Expr = format!("{op}(g, POINT(0 0))").parse().unwrap();
        assert!(expr.to_text().unwrap().starts_with(op));
    }
}

#[test]
fn spatial_op_evaluates_a_spatial_function() {
    let parse = |text: &str| text.parse::<Expr>().unwrap();
    assert_eq!(
        cql2::spatial_op(parse("POINT(1 1)"), parse("BBOX(0, 0, 2, 2)"), "s_within").unwrap(),
        Expr::Bool(true)
    );
    assert_eq!(
        cql2::spatial_op(parse("POINT(1 1)"), parse("POINT(3 3)"), "ST_Intersects").unwrap(),
        Expr::Bool(false)
    );
    assert!(matches!(
        cql2::spatial_op(parse("POINT(1 1)"), parse("POINT(1 1)"), "t_before"),
        Err(Error::OpNotImplemented(_))
    ));
}

#[test]
fn temporal_op_evaluates_a_temporal_function() {
    let parse = |text: &str| text.parse::<Expr>().unwrap();
    let day = parse("DATE('2020-01-01')");
    let noon = parse("TIMESTAMP('2020-01-01T12:00:00Z')");
    assert_eq!(
        cql2::temporal_op(noon.clone(), day.clone(), "t_during").unwrap(),
        Expr::Bool(true)
    );
    assert_eq!(
        cql2::temporal_op(day.clone(), noon.clone(), "T_CONTAINS").unwrap(),
        Expr::Bool(true)
    );
    assert!(matches!(
        cql2::temporal_op(day, noon, "s_intersects"),
        Err(Error::OpNotImplemented(_))
    ));
}

#[test]
fn a_date_range_runs_from_the_first_instant_to_the_last() {
    let range = |text: &str| DateRange::try_from(text.parse::<Expr>().unwrap()).unwrap();
    let day = range("DATE('2020-01-01')");
    assert_eq!(day.start.to_string(), "2020-01-01T00:00:00Z");
    let open = range("INTERVAL('2020-01-01T00:00:00Z', '..')");
    assert_eq!(open.end, jiff::Timestamp::MAX);
    let instant = range("TIMESTAMP('2020-01-02T00:00:00Z')");
    assert_eq!(instant.start, instant.end);
    assert!(day < instant);
    assert_eq!(
        day.partial_cmp(&range("TIMESTAMP('2020-01-01T06:00:00Z')")),
        None
    );
    assert!(matches!(
        DateRange::try_from(Expr::Float(1.0)),
        Err(Error::ExprToDateRange(_))
    ));
}

#[test]
fn a_three_dimensional_bbox_converts_to_its_footprint() {
    let bbox = Expr::BBox {
        bbox: [-94.0, 44.0, 0.0, -92.0, 46.0, 10.0]
            .map(|v| Box::new(Expr::Float(v)))
            .to_vec(),
    };
    let rect = GeoGeometry::try_from(bbox)
        .unwrap()
        .bounding_rect()
        .unwrap();
    assert_eq!((rect.min().x, rect.min().y), (-94.0, 44.0));
    assert_eq!((rect.max().x, rect.max().y), (-92.0, 46.0));
}

#[test]
fn an_operator_with_the_wrong_number_of_operands_is_an_error() {
    let reduce: fn(Expr) -> Option<Error> = |expr| expr.reduce(None).err();
    let to_text: fn(Expr) -> Option<Error> = |expr| expr.to_text().err();
    let to_sql: fn(Expr) -> Option<Error> = |expr| expr.to_sql().err();
    for (op, args, method) in [
        ("not", json!([true, false]), reduce),
        ("between", json!([1, 2]), reduce),
        ("between", json!([1, 2]), to_text),
        ("between", json!([1, 2]), to_sql),
        ("t_before", json!([{"property": "a"}]), to_sql),
        ("isNull", json!([1, 2]), to_sql),
        ("=", json!([1, 2, 3]), to_sql),
        ("like", json!([1, 2, 3]), to_sql),
        ("^", json!([1, 2, 3]), to_sql),
    ] {
        let expr: Expr = serde_json::from_value(json!({"op": op, "args": args})).unwrap();
        let error = method(expr);
        assert!(
            matches!(error, Some(Error::InvalidNumberOfArguments { .. })),
            "{op} with {args}: {error:?}"
        );
    }
}

#[test]
fn matching_an_expression_that_is_not_a_predicate_is_an_error() {
    let expr: Expr = "1 + 1".parse().unwrap();
    assert!(matches!(expr.matches(None), Err(Error::NonReduced())));
}

#[test]
fn a_parenthesized_scalar_is_a_one_item_array_for_array_operators() {
    let expr: Expr = "A_CONTAINS(tags, ('x'))".parse().unwrap();
    let json = json!({"op": "a_contains", "args": [{"property": "tags"}, ["x"]]});
    assert_eq!(expr, serde_json::from_value(json).unwrap());
}

#[test]
fn a_leap_second_is_kept_as_written() {
    // `jiff` has no leap seconds and would round it down, which moves the instant.
    let text = "TIMESTAMP('2016-12-31T23:59:60Z')";
    assert_eq!(text.parse::<Expr>().unwrap().to_text().unwrap(), text);
}

#[test]
fn distinct_date_ranges_that_share_an_instant_are_not_ordered() {
    let range = |text: &str| DateRange::try_from(text.parse::<Expr>().unwrap()).unwrap();
    let first = range("INTERVAL('2020-01-01T00:00:00Z', '2020-01-02T00:00:00Z')");
    let longer = range("INTERVAL('2020-01-01T00:00:00Z', '2020-01-03T00:00:00Z')");
    let next = range("INTERVAL('2020-01-02T00:00:00Z', '2020-01-03T00:00:00Z')");
    let later = range("INTERVAL('2020-01-03T00:00:00Z', '2020-01-04T00:00:00Z')");
    // Both ends belong to an interval, so ranges that share an instant overlap.
    assert_eq!(first.partial_cmp(&longer), None);
    assert_eq!(first.partial_cmp(&next), None);
    assert_eq!(next.partial_cmp(&first), None);
    assert!(first < later);
    assert!(later > first);
}

#[test]
fn json_is_recognized_after_whitespace() {
    let json = r#"{"op": "=", "args": [{"property": "a"}, 1]}"#;
    for whitespace in [" ", "\n", "\r\n\t"] {
        let expr: Expr = format!("{whitespace}{json}").parse().unwrap();
        assert_eq!(expr, cql2::parse_json(json).unwrap());
    }
}

/// An error from a crate cql2 uses arrives as one of cql2's own kinds, holding the original
/// error's message.
#[test]
fn errors_from_dependencies_are_cql2_kinds() {
    let error = cql2::parse_json("{").unwrap_err();
    assert!(matches!(error, Error::InvalidCql2Json(_)), "{error:?}");
    assert!(
        error.to_string().starts_with("invalid cql2-json: EOF"),
        "{error}"
    );

    let error = DateRange::try_from(Expr::Timestamp {
        timestamp: Box::new(Expr::Literal("not a timestamp".to_string())),
    })
    .unwrap_err();
    assert!(matches!(error, Error::InvalidTimestamp(_)), "{error:?}");
    assert!(
        error.to_string().starts_with("invalid timestamp: "),
        "{error}"
    );
}

/// `validate` answers no quickly however deep an invalid filter nests. A bare property isn't a
/// condition, so `NOT` around one is invalid, and collecting the reasons took about six times
/// longer for each `NOT`, running out of 8 GB at 8 levels.
#[test]
fn validate_answers_no_quickly() {
    let mut value = json!({"property": "flag"});
    for _ in 0..12 {
        value = json!({"op": "not", "args": [value]});
    }
    let validator = Validator::new().unwrap();
    assert!(matches!(validator.validate(&value), Err(Error::Validation)));

    let issue = validator
        .iter_errors(&json!({"op": "not", "args": [{"property": "flag"}]}))
        .next()
        .unwrap();
    assert!(!issue.message.is_empty());
}
