//! Exit status and standard output of the `cql2` command.

use serde_json::{json, Value};
use std::process::{Command, Output};

fn cql2(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cql2"))
        .args(args)
        .output()
        .expect("cql2 runs")
}

#[test]
fn invalid_input_exits_with_an_error() {
    for input in ["a =", r#"{"op": "="#] {
        let output = cql2(&[input]);
        assert!(!output.status.success(), "{input}");
        assert!(output.stdout.is_empty(), "{input}");
    }
}

#[test]
fn valid_input_is_written_back_in_its_own_encoding() {
    let output = cql2(&["a = 1"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        cql2::parse_text(text.trim()).unwrap(),
        cql2::parse_text("a = 1").unwrap()
    );

    let input = r#"{"op": "=", "args": [{"property": "a"}, 1]}"#;
    let output = cql2(&[input]);
    assert!(output.status.success());
    let json = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        cql2::parse_json(&json).unwrap(),
        cql2::parse_json(input).unwrap()
    );
}

#[test]
fn filter_prints_only_the_matching_items() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-filter.ndjson");
    std::fs::write(
        &path,
        "{\"properties\":{\"a\":1}}\n{\"properties\":{\"a\":2}}\n",
    )
    .unwrap();
    let output = cql2(&["--filter", path.to_str().unwrap(), "a = 1"]);
    assert!(output.status.success());
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines, [json!({"properties": {"a": 1}})]);
}

#[test]
fn sql_is_written_for_the_chosen_database() {
    for (format, expected) in [
        ("sql", "unaccent(name) = 'Zoe'\n"),
        ("ducksql", "strip_accents(name) = 'Zoe'\n"),
    ] {
        let output = cql2(&["-o", format, "ACCENTI(name) = 'Zoe'"]);
        assert!(output.status.success(), "{format}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}

#[test]
fn json_is_recognized_after_whitespace() {
    let output = cql2(&[
        "-o",
        "text",
        "\n {\"op\": \"=\", \"args\": [{\"property\": \"a\"}, 1]}",
    ]);
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "a = 1\n");
}

#[test]
fn a_filter_nested_too_deep_is_an_error() {
    let deep = format!("{}a = 1{}", "(".repeat(10_000), ")".repeat(10_000));
    let output = cql2(&[&deep]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("nests deeper than 64 levels"));
}
