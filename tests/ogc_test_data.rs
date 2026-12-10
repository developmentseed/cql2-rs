//! The test-data tests of the OGC CQL2 Abstract Test Suite (Annex A of OGC 21-065r2).
//!
//! `tests/ogc-data/predicates.txt` holds OGC's predicates with the number of items each one selects
//! from OGC's test dataset, `tests/ogc-data/ne110m4cql2.gpkg`. Each predicate is counted over the
//! items of its data source by the evaluator, and by DuckDB and PostgreSQL running its SQL. All must
//! get OGC's count, except on a row marked as a known failure.

mod postgis;

use cql2::{Expr, ToDuckSQL, ToSqlAst};
use duckdb::Connection;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

const PLACES: &str = "ne_110m_populated_places_simple";
const SOURCES: [&str; 3] = [
    "ne_110m_admin_0_countries",
    PLACES,
    "ne_110m_rivers_lake_centerlines",
];

/// One row of an OGC table: a predicate, its data source and the number of items it selects.
struct Case {
    source: String,
    predicate: String,
    expected: usize,
    /// The row's known-failure markers, `<engines>: <cause>`, or empty.
    known_failure: String,
}

/// The filter `/conf/basic-cql2/logical` builds from each row of its combinations table.
fn combination(p1: &str, p2: &str, p3: &str, p4: &str) -> String {
    format!("(NOT ({p2}) AND {p1}) OR ({p3} and {p4}) or not ({p1} OR {p4})")
}

fn cases() -> Vec<Case> {
    let text = fs::read_to_string("tests/ogc-data/predicates.txt").expect("OGC tables are present");
    let mut lines = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty());
    let mut cases = Vec::new();
    while let Some(line) = lines.next() {
        if line.starts_with("== ") {
            lines.next(); // the column names
            continue;
        }
        let (row, known_failure) = line.split_once(" # ").unwrap_or((line, ""));
        let cells: Vec<&str> = row.split(" | ").collect();
        let (source, predicate, expected) = match cells[..] {
            [source, predicate, expected] | [_, source, predicate, expected] => {
                (source, predicate.to_string(), expected)
            }
            // The combinations table, which the test method runs on one data source.
            [p1, p2, p3, p4, expected] => (PLACES, combination(p1, p2, p3, p4), expected),
            _ => panic!("unexpected row: {line}"),
        };
        cases.push(Case {
            source: source.to_string(),
            predicate,
            expected: expected.parse().expect("the count is a number"),
            known_failure: known_failure.to_string(),
        });
    }
    // OGC's eleven tables have 351 rows in total.
    assert_eq!(cases.len(), 351, "predicates.txt has lost or gained rows");
    cases
}

/// A DuckDB database with a table for each data source, read from OGC's GeoPackage.
fn duckdb_tables() -> duckdb::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("SET TimeZone = 'UTC'; INSTALL spatial; LOAD spatial;")?;
    for source in SOURCES {
        conn.execute_batch(&format!(
            "CREATE TABLE {source} AS
             SELECT * FROM st_read('tests/ogc-data/ne110m4cql2.gpkg', layer = '{source}')"
        ))?;
    }
    Ok(conn)
}

/// The rows of a table as the JSON items `Expr::filter` reads.
fn items(conn: &Connection, source: &str) -> duckdb::Result<Vec<Value>> {
    let mut statement = conn.prepare(&format!(
        "SELECT to_json(item)
         FROM (SELECT * REPLACE (ST_AsGeoJSON(geom)::JSON AS geom) FROM {source}) AS item"
    ))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?).expect("DuckDB writes valid JSON")))
        .collect()
}

/// Fails if an unmarked row does not get OGC's count, or a marked row does.
fn check(engine: &str, mut count: impl FnMut(&Case) -> Result<usize, String>) {
    let mut problems = Vec::new();
    for case in cases() {
        let known = case
            .known_failure
            .split("; ")
            .filter_map(|marker| marker.split_once(": "))
            .any(|(engines, _)| engines.split(", ").any(|e| e == engine));
        let outcome = count(&case);
        if (outcome == Ok(case.expected)) == known {
            let problem = if known {
                "passes, remove its marker"
            } else {
                "fails"
            };
            problems.push(format!(
                "{problem}: {} | got {outcome:?}, OGC gives {}",
                case.predicate, case.expected
            ));
        }
    }
    assert!(problems.is_empty(), "{engine}:\n{}", problems.join("\n"));
}

#[test]
fn ogc_predicates_select_ogc_counts_in_the_evaluator() -> duckdb::Result<()> {
    let conn = duckdb_tables()?;
    let mut sources = BTreeMap::new();
    for source in SOURCES {
        sources.insert(source, items(&conn, source)?);
    }
    check("evaluator", |case| {
        let expr: Expr = case
            .predicate
            .parse()
            .map_err(|e: cql2::Error| e.to_string())?;
        let items = &sources[case.source.as_str()];
        let matched = expr.filter(items).map_err(|e| e.to_string())?;
        Ok(matched.len())
    });
    Ok(())
}

#[test]
fn ogc_predicates_select_ogc_counts_in_duckdb() -> duckdb::Result<()> {
    let conn = duckdb_tables()?;
    check("DuckDB", |case| {
        let expr: Expr = case
            .predicate
            .parse()
            .map_err(|e: cql2::Error| e.to_string())?;
        let sql = expr.to_ducksql().map_err(|e| e.to_string())?;
        let query = format!("SELECT count(*) FROM {} WHERE {sql}", case.source);
        conn.query_row(&query, [], |row| row.get::<_, usize>(0))
            .map_err(|e| format!("{query}: {e}"))
    });
    Ok(())
}

/// Creates a table for each data source in PostgreSQL, from the ones in DuckDB.
fn create_postgis_tables(conn: &Connection) -> duckdb::Result<()> {
    for source in SOURCES {
        let file = format!("{}/{source}.csv", env!("CARGO_TARGET_TMPDIR"));
        conn.execute_batch(&format!(
            "COPY (SELECT * REPLACE (ST_AsHexWKB(geom) AS geom) FROM {source}) TO '{file}' (HEADER false)"
        ))?;
        let columns: String = conn.query_row(
            "SELECT string_agg(format('\"{}\" {}', column_name,
                 CASE WHEN data_type LIKE 'GEOMETRY%' THEN 'geometry'
                      WHEN data_type = 'DOUBLE' THEN 'double precision'
                      ELSE data_type END), ', ' ORDER BY column_index)
             FROM duckdb_columns() WHERE table_name = ?",
            [source],
            |row| row.get(0),
        )?;
        let rows = fs::read_to_string(&file).expect("DuckDB wrote the file");
        postgis::execute(&format!(
            "CREATE TABLE {source} ({columns});\nCOPY {source} FROM stdin (FORMAT csv);\n{rows}\\.\n"
        ));
    }
    Ok(())
}

#[test]
#[ignore = "needs the PostGIS container of scripts/test-postgis"]
fn ogc_predicates_select_ogc_counts_in_postgis() -> duckdb::Result<()> {
    create_postgis_tables(&duckdb_tables()?)?;
    let queries: Vec<String> = cases()
        .iter()
        .map(|case| {
            let expr: Expr = case.predicate.parse().expect("the predicate parses");
            let sql = expr.to_sql().expect("the predicate has SQL");
            format!("SELECT count(*) FROM {} WHERE {sql}", case.source)
        })
        .collect();
    let mut outcomes = postgis::select(&queries).into_iter().zip(&queries);
    check("PostgreSQL", |_| {
        let (count, query) = outcomes.next().expect("each case has an outcome");
        let count = count.map_err(|e| format!("{query}: {e}"))?;
        Ok(count.parse().expect("the count is a number"))
    });
    Ok(())
}

/// The polygon in OGC's Table 14 selects the same number of items when it is written as GeoJSON.
#[test]
fn a_geojson_polygon_selects_ogc_count() -> duckdb::Result<()> {
    let expected = cases()
        .into_iter()
        .find(|c| {
            c.source == "ne_110m_admin_0_countries"
                && c.predicate == "S_INTERSECTS(geom,POLYGON((0 40,10 40,10 50,0 50,0 40)))"
        })
        .expect("the row is in predicates.txt")
        .expected;
    let polygon = json!({
        "type": "Polygon",
        "coordinates": [[[0, 40], [10, 40], [10, 50], [0, 50], [0, 40]]]
    });
    let expr: Expr = serde_json::from_value(json!(
        {"op": "s_intersects", "args": [{"property": "geom"}, polygon]}
    ))
    .unwrap();

    let conn = duckdb_tables()?;
    let items = items(&conn, "ne_110m_admin_0_countries")?;
    assert_eq!(expr.filter(&items).unwrap().len(), expected, "evaluator");

    let sql = expr.to_ducksql().unwrap();
    let query = format!("SELECT count(*) FROM ne_110m_admin_0_countries WHERE {sql}");
    let count: usize = conn.query_row(&query, [], |row| row.get(0))?;
    assert_eq!(count, expected, "DuckDB: {query}");
    Ok(())
}
