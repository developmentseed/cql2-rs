mod postgis;

use cql2::{Expr, ToDuckSQL, ToSqlAst};
use duckdb::{params, Connection, Result};
use serde_json::{json, Value};
use std::fs;

#[test]
fn operators_duckdb_filter() -> Result<()> {
    // Initialize in-memory DuckDB
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(r"
        SET TimeZone='UTC';
        INSTALL SPATIAL;
        LOAD SPATIAL;
        CREATE TABLE test AS SELECT * REPLACE (st_geomfromgeojson(geom) as geom) from 'tests/cql2testdata.ndjson';
    ")?;

    // Load operators tests
    let tests =
        fs::read_to_string("tests/operators_expected.txt").expect("Failed to read operators tests");
    let mut lines = tests.lines();

    while let Some(query) = lines.next() {
        let expected_line = lines
            .next()
            .unwrap_or_else(|| panic!("Missing expected output for query: {}", query));
        // Parse expression and generate WHERE clause
        let expr: Expr = query
            .parse()
            .unwrap_or_else(|_| panic!("Failed to parse query '{}'", query));
        let where_clause = expr.to_ducksql().expect("to_ducksql failed");

        // Build and execute DuckDB query on the NDJSON source
        let sql = format!(
            "select array_to_string(array_agg(intfield::text), ' ') from test where {}",
            where_clause
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        // `array_agg` over no rows is NULL, which is the empty selection.
        let ids: String = rows
            .next()?
            .expect("aggregate query always returns one row")
            .get::<_, Option<String>>(0)
            .expect("Failed to get result")
            .unwrap_or_default();
        assert_eq!(
            ids, expected_line,
            "Query '{}' returned '{}', expected '{}'",
            query, ids, expected_line
        );
    }
    Ok(())
}

/// The rows `query` selects, according to the evaluator and according to DuckDB.
///
/// Both are given the same records and the same expression, so a difference between the two is a
/// difference in what the expression means to each of them.
fn both_engines(
    conn: &Connection,
    table: &str,
    items: &[Value],
    query: &str,
) -> Result<(Vec<i64>, Vec<i64>)> {
    let expr: Expr = query
        .parse()
        .unwrap_or_else(|e| panic!("'{query}' does not parse: {e}"));

    let evaluated: Vec<i64> = expr
        .filter(items)
        .expect("the evaluator runs the filter")
        .iter()
        .map(|item| item["id"].as_i64().expect("every record has an id"))
        .collect();

    let where_clause = expr.to_ducksql().expect("expression renders as DuckDB SQL");
    let sql = format!("select id from {table} where {where_clause} order by id");
    let mut statement = conn
        .prepare(&sql)
        .unwrap_or_else(|e| panic!("DuckDB rejected '{sql}': {e}"));
    let queried: Vec<i64> = statement
        .query_map([], |row| row.get(0))?
        .collect::<Result<_>>()?;

    Ok((evaluated, queried))
}

// A backslash, a percent and an underscore all appear in the data, so an escape that is not
// honoured selects visibly different rows rather than merely fewer.
const LIKE_ROWS: [(i64, &str); 6] = [
    (1, "item_1"),
    (2, "itemX1"),
    (3, "item%1"),
    (4, r"item\1"),
    (5, "itemq1"),
    (6, "item_2"),
];

const LIKE_CASES: [(&str, &[i64]); 5] = [
    // An escaped wildcard is the literal character.
    (r"like(textfield, 'item\_1')", &[1]),
    (r"like(textfield, 'item\%1')", &[3]),
    // An escaped backslash is a literal backslash.
    (r"like(textfield, 'item\\1')", &[4]),
    // An unescaped wildcard is still a wildcard: `_` is one character, `%` is any run.
    ("like(textfield, 'item_1')", &[1, 2, 3, 4, 5]),
    ("like(textfield, 'item%')", &[1, 2, 3, 4, 5, 6]),
];

const ARRAY_ROWS: [(i64, &str); 4] = [
    (1, "[1, 2, 3]"),
    // The same set, written in another order, and with a repeat.
    (2, "[3, 2, 1]"),
    (3, "[1, 2, 2, 3]"),
    // A different set.
    (4, "[1, 2]"),
];

const ARRAY_CASES: [(&str, &[i64]); 8] = [
    ("a_equals(intarrayfield, (3, 2, 1))", &[1, 2, 3]),
    ("a_equals((3, 2, 1), intarrayfield)", &[1, 2, 3]),
    ("a_equals(intarrayfield, (1, 2, 2, 3))", &[1, 2, 3]),
    ("a_equals(intarrayfield, (1, 2))", &[4]),
    ("a_equals(intarrayfield, (1, 2, 3, 4))", &[]),
    // The other array predicates are unchanged, and still agree.
    ("a_contains(intarrayfield, (2, 3))", &[1, 2, 3]),
    ("a_containedby(intarrayfield, (1, 2, 3))", &[1, 2, 3, 4]),
    ("a_overlaps(intarrayfield, (3, 9))", &[1, 2, 3]),
];

/// A `LIKE` pattern means the same thing to the evaluator and to DuckDB.
///
/// The evaluator's matcher escapes with `\`, as PostgreSQL does. DuckDB has no default escape
/// character, so a pattern reaches it meaning something else entirely unless the escape is stated:
/// `'item\_1'` selects `item_1` here and, without an `ESCAPE` clause, nothing at all there.
#[test]
fn like_reads_one_pattern_in_both_engines() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("CREATE TABLE strings (id BIGINT, textfield VARCHAR)")?;
    for (id, text) in LIKE_ROWS {
        // Bound as a parameter, so the value in the table is the value written here.
        conn.execute("INSERT INTO strings VALUES (?, ?)", params![id, text])?;
    }
    let items: Vec<Value> = LIKE_ROWS
        .iter()
        .map(|(id, text)| json!({"id": id, "textfield": text}))
        .collect();

    for (query, expected) in LIKE_CASES {
        let (evaluated, queried) = both_engines(&conn, "strings", &items, query)?;
        assert_eq!(evaluated, expected, "the evaluator disagrees on {query}");
        assert_eq!(queried, expected, "DuckDB disagrees on {query}");
    }
    Ok(())
}

/// `a_equals` compares two arrays as sets in both engines.
///
/// The evaluator collects each operand into a `HashSet`, so neither order nor a repeated element
/// changes the answer. SQL's `=` on arrays is positional, so rendering `a_equals` as `=` made
/// `a_equals(intarrayfield, (3,2,1))` true here and false in DuckDB for a row holding `[1,2,3]`.
#[test]
fn a_equals_is_set_equality_in_both_engines() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("CREATE TABLE arrays (id BIGINT, intarrayfield BIGINT[])")?;
    for (id, elements) in ARRAY_ROWS {
        conn.execute_batch(&format!("INSERT INTO arrays VALUES ({id}, {elements})"))?;
    }
    let items: Vec<Value> = ARRAY_ROWS
        .iter()
        .map(|(id, elements)| {
            json!({"id": id, "intarrayfield": serde_json::from_str::<Value>(elements).unwrap()})
        })
        .collect();

    for (query, expected) in ARRAY_CASES {
        let (evaluated, queried) = both_engines(&conn, "arrays", &items, query)?;
        assert_eq!(evaluated, expected, "the evaluator disagrees on {query}");
        assert_eq!(queried, expected, "DuckDB disagrees on {query}");
    }
    Ok(())
}

#[test]
#[ignore = "needs the PostGIS container of scripts/test-postgis"]
fn like_and_array_functions_select_the_same_rows_in_postgis() {
    let like_rows = LIKE_ROWS.map(|(id, text)| format!("({id}, '{text}')"));
    let array_rows = ARRAY_ROWS.map(|(id, elements)| format!("({id}, ARRAY{elements})"));
    // `integer[]`, because PostgreSQL has no `bigint[] && integer[]` and reads `ARRAY[3, 9]` as
    // `integer[]`.
    postgis::execute(&format!(
        "CREATE TABLE strings (id bigint, textfield text);
         INSERT INTO strings VALUES {};
         CREATE TABLE arrays (id bigint, intarrayfield integer[]);
         INSERT INTO arrays VALUES {};",
        like_rows.join(", "),
        array_rows.join(", "),
    ));

    let cases: Vec<_> = LIKE_CASES
        .iter()
        .map(|case| ("strings", case))
        .chain(ARRAY_CASES.iter().map(|case| ("arrays", case)))
        .collect();
    let queries: Vec<String> = cases
        .iter()
        .map(|(table, (query, _))| {
            let sql = query.parse::<Expr>().unwrap().to_sql().unwrap();
            format!("SELECT string_agg(id::text, ' ' ORDER BY id) FROM {table} WHERE {sql}")
        })
        .collect();
    for ((_, (query, expected)), ids) in cases.iter().zip(postgis::select(&queries)) {
        let expected: Vec<String> = expected.iter().map(i64::to_string).collect();
        assert_eq!(ids, Ok(expected.join(" ")), "{query}");
    }

    // With `standard_conforming_strings` off, PostgreSQL reads a backslash in a plain string as
    // the start of an escape, so the patterns must select the same rows that way too.
    let setting = "SELECT set_config('standard_conforming_strings', 'off', false)".to_string();
    let nonstandard: Vec<String> = std::iter::once(setting)
        .chain(queries[..LIKE_CASES.len()].iter().cloned())
        .collect();
    let results = postgis::select(&nonstandard);
    assert_eq!(results[0], Ok("off".to_string()));
    for ((query, expected), ids) in LIKE_CASES.iter().zip(&results[1..]) {
        let expected: Vec<String> = expected.iter().map(i64::to_string).collect();
        assert_eq!(
            ids,
            &Ok(expected.join(" ")),
            "{query} with standard_conforming_strings off"
        );
    }
}

/// Numbers that SQL has no literal for, which `1 / 0` and `0 / 0` reduce to.
const NON_FINITE: [f64; 3] = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN];

#[test]
fn duckdb_reads_infinity_and_nan() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    for value in NON_FINITE {
        let sql = Expr::Float(value).to_ducksql().unwrap();
        let read: f64 = conn.query_row(&format!("SELECT {sql}"), [], |row| row.get(0))?;
        assert_eq!(read.to_string(), value.to_string(), "{sql}");
    }
    Ok(())
}

#[test]
#[ignore = "needs the PostGIS container of scripts/test-postgis"]
fn infinity_and_nan_are_read_in_postgis() {
    let queries = NON_FINITE.map(|value| {
        let sql = Expr::Float(value).to_sql().unwrap();
        format!("SELECT {sql}")
    });
    let expected = ["Infinity", "-Infinity", "NaN"].map(|name| Ok(name.to_string()));
    assert_eq!(postgis::select(&queries), expected);
}

/// `div` divides and truncates toward zero, as the evaluator does: `-5 div 2` is `-2`, not `-3`.
const DIV_CASES: [(&str, f64); 4] = [
    ("5 div 2", 2.0),
    ("-5 div 2", -2.0),
    ("5 div -2", -2.0),
    ("7.5 div 2", 3.0),
];

#[test]
fn div_truncates_toward_zero_in_duckdb() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    for (cql2, expected) in DIV_CASES {
        let expr: Expr = cql2.parse().unwrap();
        assert_eq!(
            expr.clone().reduce(None).unwrap(),
            Expr::Float(expected),
            "{cql2}"
        );
        let sql = expr.to_ducksql().unwrap();
        let read: f64 = conn.query_row(&format!("SELECT {sql}"), [], |row| row.get(0))?;
        assert_eq!(read, expected, "{sql}");
    }
    Ok(())
}

#[test]
#[ignore = "needs the PostGIS container of scripts/test-postgis"]
fn div_truncates_toward_zero_in_postgis() {
    let queries = DIV_CASES.map(|(cql2, _)| {
        let sql = cql2.parse::<Expr>().unwrap().to_sql().unwrap();
        format!("SELECT ({sql})::float8")
    });
    let expected = DIV_CASES.map(|(_, value)| Ok(value.to_string()));
    assert_eq!(postgis::select(&queries), expected);
}
