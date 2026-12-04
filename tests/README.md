# Tests

The top level `examples` directory is copied directly from <https://github.com/opengeospatial/ogcapi-features/tree/cql2-1.0.0/cql2/standard/schema/examples>.

## Expected test output

Expected files should end with ".out". The first line of each test should be the input in either CQL2 Text or CQL2 JSON. The second line is the expected output in CQL2 Text. The third line is the expected output in CQL2 JSON. All input should be formatted to fit in a single line.

To regenerate the expected output:

```shell
tests/generate-expected
```

This rewrites lines two and three of each existing `.out` file from the input on line one, using
this crate's own output, so check every line it changes and say why. Adding a new case means
creating the file with its input line first.

## Operator expectations

`operators_tests.txt` lists one query per line. `operators_expected.txt` gives each query followed
by the `intfield` of every row of `cql2testdata.ndjson` it selects. It is written by this crate's
own CLI (`--filter`, needs `jq`), so check every line it changes and say why:

```shell
tests/generate_expected_qcounts
```

## Reduction fixtures

`reductions.txt` holds pairs of lines: an expression in cql2-text, then what it reduces to against
the item in `reduce_tests.rs`.

## Property tests

`proptest_roundtrip.rs` checks generated expressions. Set `PROPTEST_CASES` for a longer run.

## OGC conformance tests

The Abstract Test Suite's expressions, in `ats/expressions.txt`, include the value-to-value
comparisons of `/conf/property-property/comparison-value-value`, which are also evaluated.

## OGC test data

`ogc-data/predicates.txt` copies, row by row, the "Predicates and expected results" tables of the
Abstract Test Suite's test-data tests and the combinations table of `/conf/basic-cql2/logical`,
from OGC's `cql2/standard/annex_ats_*.adoc` at tag `cql2-1.0.0` (commit
`5788bf0dabd8fb4ffdeb4aefea547d308843aeb1`). `ogc_test_data.rs` runs each predicate against its
data source, in the evaluator, in DuckDB and in PostgreSQL, and checks the count OGC gives.

The data sources are the layers of `ogc-data/ne110m4cql2.gpkg`, OGC's GeoPackage from
`cql2/standard/data` at the same commit, unmodified. DuckDB reads it with its spatial extension,
and the evaluator gets the same rows as JSON.

A row that does not get OGC's count ends in a marker, ` # <engines>: <cause>`, where the engines are
`evaluator`, `DuckDB` or `PostgreSQL`. The test fails if a marked row starts getting OGC's count, so remove
its marker when that happens.
