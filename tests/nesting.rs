//! How deep a filter may nest. Reading, writing and evaluating recurse once for each level, so a
//! filter past `MAX_NESTING` is refused instead of running out of stack.

use cql2::{Error, Expr, MAX_NESTING};

fn is_too_deep(result: Result<Expr, Error>) -> bool {
    match result {
        Err(Error::NestingTooDeep(limit)) => limit == MAX_NESTING,
        Err(Error::InvalidCql2Json(err)) => err.to_string().contains("nests deeper than 64 levels"),
        _ => false,
    }
}

/// `NOT` around `true` is two levels, and each `NOT` is one more.
#[test]
fn text_and_json_allow_the_same_depth() {
    let text = |nots: usize| format!("{}true", "NOT ".repeat(nots));
    let json = |nots: usize| {
        format!(
            "{}true{}",
            r#"{"op":"not","args":["#.repeat(nots),
            "]}".repeat(nots)
        )
    };
    for (source, nots) in [(text(63), 63), (json(63), 63)] {
        let expr: Expr = source.parse().unwrap();
        assert!(expr.to_text().is_ok(), "{nots} NOTs");
        assert!(expr.to_json().is_ok(), "{nots} NOTs");
    }
    assert!(is_too_deep(text(64).parse()));
    // Here serde_json's own limit of 128 nested objects and arrays is reached first.
    assert!(json(64).parse::<Expr>().is_err());
}

/// A list is one level and one JSON array, so nested lists reach the limit before serde_json's.
/// `IN` is one level, each list one more, and the `1` inside them one more.
#[test]
fn nested_lists_in_json_are_counted() {
    let json = |lists: usize| {
        format!(
            r#"{{"op":"in","args":[{{"property":"a"}},{}1{}]}}"#,
            "[".repeat(lists),
            "]".repeat(lists)
        )
    };
    assert!(json(62).parse::<Expr>().is_ok());
    assert!(is_too_deep(json(63).parse()));
}

/// Each input nests far past the limit, each in a different way.
#[test]
fn deep_text_is_refused() {
    let n = 10_000;
    for source in [
        format!("{}a = 1{}", "(".repeat(n), ")".repeat(n)),
        format!("{}a{} = 1", "f(".repeat(n), ")".repeat(n)),
        format!("{}a = 1", "NOT ".repeat(n)),
        format!("a = {}1", "- ".repeat(n)),
        format!("a = {}b", "-".repeat(n)),
        vec!["a"; n].join(" = "),
        vec!["a"; n].join(" < "),
        format!("x = {}", vec!["a"; n].join(" ^ ")),
        format!("x = a{}", " - b + c".repeat(n / 2)),
        format!("x = {}", vec!["a"; n].join(" + ")),
    ] {
        assert!(is_too_deep(source.parse()), "{}", &source[..40]);
    }
}

/// `a = a` is two levels, and each `=` in the chain is one more.
#[test]
fn a_chain_of_comparisons_is_counted() {
    let chain = |names: usize| vec!["a"; names].join(" = ");
    let expr: Expr = chain(64).parse().unwrap();
    assert!(expr.to_text().is_ok());
    assert!(is_too_deep(chain(65).parse()));
}

/// The parentheses are counted before the grammar runs, so redundant ones count as well.
#[test]
fn parentheses_are_counted() {
    let wrapped = |n: usize| format!("{}a = 1{}", "(".repeat(n), ")".repeat(n));
    assert!(wrapped(64).parse::<Expr>().is_ok());
    assert!(is_too_deep(wrapped(65).parse()));
    // A parenthesis inside a string or a quoted name is text.
    let quoted = format!("a = '{}' AND \"{}\" = 1", "(".repeat(100), "(".repeat(100));
    assert!(quoted.parse::<Expr>().is_ok());
}

/// A grouping and a list are one rule. As two rules that start alike, a mistake inside 40
/// parentheses would be parsed 2^40 times.
#[test]
fn a_mistake_inside_parentheses_fails_at_once() {
    for source in [
        format!("{}a = {}", "(".repeat(40), ")".repeat(40)),
        format!("{}a = 1", "(".repeat(40)),
        format!("x IN {}1, {}", "(".repeat(40), ")".repeat(40)),
    ] {
        assert!(source.parse::<Expr>().is_err());
    }
}

/// A chain of `AND` is one operation, so its length doesn't count.
#[test]
fn a_long_and_chain_is_one_level() {
    let source = vec!["a = 1"; 10_000].join(" AND ");
    let expr: Expr = source.parse().unwrap();
    let Expr::Operation { op, args } = &expr else {
        panic!("expected one operation, got {expr:?}");
    };
    assert_eq!((op.as_str(), args.len()), ("and", 10_000));
    assert!(expr.to_text().is_ok());
    assert!(cql2::ToSqlAst::to_sql(&expr).is_ok());
}
